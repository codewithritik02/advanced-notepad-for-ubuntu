import type { ContextMenuEntry } from "../../../components/ui/ContextMenu/ContextMenu";
import { MAX_NOTEBOOK_NESTING_DEPTH } from "../../../services/storage/limits.ts";
import type { Notebook } from "../../notebooks/types";
import type { Tag } from "../../tags/types";
import type { ExplorerSectionId } from "../types";
import type { TreeNoteItem } from "../../../services/storage/types";

export interface ExplorerMenuActions {
  onNewNote: (notebookId: string | null) => void;
  onNewNotebook: (parentId: string | null) => void;
  onImportNotes: () => void;
  onOpenExportPage: () => void;
  onExportAllNotes: () => void;
  onExportUnfiledNotes: () => void;
  onExportNotebook: (notebook: Notebook) => void;
  onExportNote: (noteId: string) => void;
  onExpandAllNotebooks: () => void;
  onCollapseAllNotebooks: () => void;
  onToggleSection: (sectionId: ExplorerSectionId) => void;
  onRefreshBucket: (sectionId: ExplorerSectionId) => void;
  onNewTag: () => void;
  onManageTags: () => void;
  onRenameTag: (tag: Tag) => void;
  onDeleteTag: (tag: Tag) => void;
  onEmptyTrash: () => void;
  onMoveNotebook: (notebook: Notebook) => void;
  onRenameNotebook: (notebook: Notebook) => void;
  onDeleteNotebook: (notebook: Notebook) => void;
  onOpenNote: (noteId: string, isTrash: boolean) => void;
  onRenameNote: (note: TreeNoteItem) => void;
  onMoveNote: (note: TreeNoteItem) => void;
  onToggleFavorite: (note: TreeNoteItem) => void;
  onTogglePin: (note: TreeNoteItem) => void;
  onToggleHidden: (note: TreeNoteItem) => void;
  onDuplicateNote: (note: TreeNoteItem) => void;
  onCopyInternalLink: (note: TreeNoteItem) => void;
  onTrashNote: (note: TreeNoteItem) => void;
  onRestoreNote: (note: TreeNoteItem) => void;
  onPermanentlyDeleteNote: (note: TreeNoteItem) => void;
}

export function buildBlankMenuItems(actions: ExplorerMenuActions): ContextMenuEntry[] {
  return [
    { id: "new-note", label: "New Note", shortcut: "Ctrl+N", onSelect: () => actions.onNewNote(null) },
    { id: "new-notebook", label: "New Notebook", onSelect: () => actions.onNewNotebook(null) },
    { id: "import", label: "Import Notes…", onSelect: actions.onImportNotes },
    { type: "separator", id: "sep-1" },
    { id: "export-all", label: "Export All Notes", onSelect: actions.onExportAllNotes },
    { id: "collapse-all", label: "Collapse All Folders", onSelect: actions.onCollapseAllNotebooks },
  ];
}

export function buildSectionMenuItems(
  sectionId: ExplorerSectionId,
  expanded: boolean,
  count: number | undefined,
  actions: ExplorerMenuActions,
): ContextMenuEntry[] {
  switch (sectionId) {
    case "all-notes":
      return [
        { id: "new-note", label: "New Note", shortcut: "Ctrl+N", onSelect: () => actions.onNewNote(null) },
        { id: "import", label: "Import Notes…", onSelect: actions.onImportNotes },
        {
          id: "export-all",
          label: "Export All Notes",
          disabled: count === 0,
          onSelect: actions.onExportAllNotes,
        },
        { type: "separator", id: "sep-1" },
        { id: "expand-all", label: "Expand All Folders", onSelect: actions.onExpandAllNotebooks },
        { id: "collapse-all", label: "Collapse All Folders", onSelect: actions.onCollapseAllNotebooks },
      ];
    case "unfiled":
      return [
        { id: "new-unfiled", label: "New Unfiled Note", onSelect: () => actions.onNewNote(null) },
        {
          id: "export-unfiled",
          label: "Export Unfiled Notes",
          disabled: count === 0,
          onSelect: actions.onExportUnfiledNotes,
        },
      ];
    case "favorites":
      return [
        {
          id: "toggle",
          label: expanded ? "Collapse" : "Expand",
          onSelect: () => actions.onToggleSection("favorites"),
        },
        { id: "refresh", label: "Refresh", onSelect: () => actions.onRefreshBucket("favorites") },
      ];
    case "notebooks":
      return [
        { id: "new-notebook", label: "New Notebook", onSelect: () => actions.onNewNotebook(null) },
        { type: "separator", id: "sep-1" },
        { id: "expand-all", label: "Expand All Folders", onSelect: actions.onExpandAllNotebooks },
        { id: "collapse-all", label: "Collapse All Folders", onSelect: actions.onCollapseAllNotebooks },
      ];
    case "tags":
      return [
        { id: "new-tag", label: "New Tag", onSelect: actions.onNewTag },
        { id: "manage-tags", label: "Manage Tags…", onSelect: actions.onManageTags },
      ];
    case "trash":
      return [
        {
          id: "toggle",
          label: expanded ? "Collapse" : "Expand",
          onSelect: () => actions.onToggleSection("trash"),
        },
        { type: "separator", id: "sep-1" },
        {
          id: "empty-trash",
          label: "Empty Trash",
          danger: true,
          disabled: !count || count === 0,
          title: !count || count === 0 ? "Trash is already empty" : undefined,
          onSelect: actions.onEmptyTrash,
        },
      ];
  }
}

export function buildNotebookMenuItems(
  notebook: Notebook,
  depthOneBased: number,
  actions: ExplorerMenuActions,
): ContextMenuEntry[] {
  const canCreateChild = depthOneBased < MAX_NOTEBOOK_NESTING_DEPTH;
  return [
    { id: "new-note", label: "New Note", onSelect: () => actions.onNewNote(notebook.id) },
    {
      id: "new-sub",
      label: "New Sub-notebook",
      disabled: !canCreateChild,
      title: canCreateChild
        ? undefined
        : `Maximum nesting depth (${MAX_NOTEBOOK_NESTING_DEPTH} levels) reached`,
      onSelect: () => actions.onNewNotebook(notebook.id),
    },
    { type: "separator", id: "sep-1" },
    { id: "move", label: "Move to…", onSelect: () => actions.onMoveNotebook(notebook) },
    { id: "rename", label: "Rename", shortcut: "F2", onSelect: () => actions.onRenameNotebook(notebook) },
    { id: "export", label: "Export Notebook", onSelect: () => actions.onExportNotebook(notebook) },
    { type: "separator", id: "sep-2" },
    { id: "delete", label: "Delete", danger: true, onSelect: () => actions.onDeleteNotebook(notebook) },
  ];
}

export function buildNoteMenuItems(
  note: TreeNoteItem,
  isTrash: boolean,
  actions: ExplorerMenuActions,
): ContextMenuEntry[] {
  if (isTrash || note.isDeleted) {
    return [
      { id: "open", label: "Open (Read-only)", onSelect: () => actions.onOpenNote(note.id, true) },
      { type: "separator", id: "sep-1" },
      { id: "restore", label: "Restore Note", onSelect: () => actions.onRestoreNote(note) },
      {
        id: "delete-perm",
        label: "Delete Permanently",
        danger: true,
        onSelect: () => actions.onPermanentlyDeleteNote(note),
      },
    ];
  }

  return [
    { id: "open", label: "Open", onSelect: () => actions.onOpenNote(note.id, false) },
    { id: "rename", label: "Rename", shortcut: "F2", onSelect: () => actions.onRenameNote(note) },
    { id: "move", label: "Move to Notebook…", onSelect: () => actions.onMoveNote(note) },
    { type: "separator", id: "sep-1" },
    {
      id: "star",
      label: note.isFavorite ? "Remove from Favorites" : "Add to Favorites",
      onSelect: () => actions.onToggleFavorite(note),
    },
    {
      id: "pin",
      label: note.isPinned ? "Unpin Note" : "Pin Note",
      onSelect: () => actions.onTogglePin(note),
    },
    {
      id: "hide",
      label: note.isHidden ? "Unhide Note" : "Hide Note",
      onSelect: () => actions.onToggleHidden(note),
    },
    { type: "separator", id: "sep-2" },
    { id: "duplicate", label: "Duplicate Note", onSelect: () => actions.onDuplicateNote(note) },
    { id: "copy-link", label: "Copy Internal Link", onSelect: () => actions.onCopyInternalLink(note) },
    { id: "export", label: "Export Note", onSelect: () => actions.onExportNote(note.id) },
    { type: "separator", id: "sep-3" },
    {
      id: "trash",
      label: "Move to Trash",
      shortcut: "Del",
      danger: true,
      onSelect: () => actions.onTrashNote(note),
    },
  ];
}

export function buildTagMenuItems(tag: Tag, actions: ExplorerMenuActions): ContextMenuEntry[] {
  return [
    { id: "rename", label: "Rename Tag", onSelect: () => actions.onRenameTag(tag) },
    { type: "separator", id: "sep-1" },
    { id: "delete", label: "Delete Tag", danger: true, onSelect: () => actions.onDeleteTag(tag) },
  ];
}
