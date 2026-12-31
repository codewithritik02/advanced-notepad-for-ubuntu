import { invoke } from "@tauri-apps/api/core";
import {
  CreateNoteInput,
  EmptyTrashResult,
  ListNotesOptions,
  ListTreeNotesOptions,
  Note,
  NoteCountsDto,
  NoteMetadata,
  PermanentDeleteResult,
  TrashedNoteItem,
  TreeNoteItem,
  UpdateNoteInput,
} from "./types";
import { DEFAULT_PAGE_SIZE } from "./limits";

export const notesStorage = {
  /**
   * Retrieves notes list ordered by pinned status and last modification date.
   * Supports filtering by notebook or unfiled status, and bounded previews (Phase 13, Task 9).
   */
  async list(options?: ListNotesOptions | boolean): Promise<Note[]> {
    if (typeof options === "boolean") {
      return await invoke<Note[]>("list_notes", {
        includeDeleted: options,
        limit: DEFAULT_PAGE_SIZE,
        offset: 0,
        contentLimit: 300,
        includeHidden: false,
      });
    }
    const {
      includeDeleted = false,
      notebookId,
      unfiledOnly = false,
      limit = DEFAULT_PAGE_SIZE,
      offset = 0,
      contentLimit = 300,
      includeHidden = false,
    } = options || {};
    return await invoke<Note[]>("list_notes", {
      includeDeleted,
      notebookId: notebookId ?? null,
      unfiledOnly,
      limit: limit ?? null,
      offset: offset ?? null,
      contentLimit: contentLimit ?? null,
      includeHidden,
    });
  },

  /**
   * Retrieves lightweight note metadata rows for the Explorer tree without
   * reading or decrypting content, preview, or description.
   */
  async listTreeItems(options: ListTreeNotesOptions = {}): Promise<TreeNoteItem[]> {
    const {
      notebookId = null,
      unfiledOnly = false,
      favoritesOnly = false,
      tagId = null,
      trashedOnly = false,
      includeHidden = false,
      limit = DEFAULT_PAGE_SIZE,
      offset = 0,
      sort = "modified",
    } = options;
    return await invoke<TreeNoteItem[]>("list_tree_note_items", {
      notebookId,
      unfiledOnly,
      favoritesOnly,
      tagId,
      trashedOnly,
      includeHidden,
      limit,
      offset,
      sort,
    });
  },

  /**
   * Returns the subset of note IDs that are active and visible without loading or decrypting
   * note bodies.
   */
  async filterVisibleIds(ids: string[], includeHidden: boolean = false): Promise<string[]> {
    if (!ids || ids.length === 0) return [];
    return await invoke<string[]>("filter_visible_note_ids", { ids, includeHidden });
  },

  /**
   * Retrieves aggregate counts of active, favorite, unfiled, trashed, and per-notebook notes without loading full records (Task 9).
   * async getNoteCounts(): Promise<NoteCountsDto>
   */
  async getNoteCounts(includeHidden: boolean = false): Promise<NoteCountsDto> {
    return await invoke<NoteCountsDto>("get_note_counts", { includeHidden });
  },

  /**
   * Retrieves a single note by unique ID.
   */
  async get(id: string): Promise<Note | null> {
    return await invoke<Note | null>("get_note", { id });
  },

  /**
   * Creates a new note in SQLite.
   */
  async create(input: CreateNoteInput = {}): Promise<Note> {
    return await invoke<Note>("create_note", { dto: input });
  },

  /**
   * Atomically duplicates an active note (including description, content, format,
   * notebook placement, hidden status, and all tags).
   */
  async duplicate(id: string): Promise<Note> {
    return await invoke<Note>("duplicate_note", { id });
  },

  /**
   * Updates an existing note in SQLite.
   */
  async update(id: string, input: UpdateNoteInput): Promise<Note> {
    return await invoke<Note>("update_note", { id, dto: input });
  },

  /**
   * Moves a note to a target notebook, or unfiles it when notebookId is null.
   */
  async moveToNotebook(id: string, notebookId: string | null): Promise<Note> {
    return await invoke<Note>("move_note_to_notebook", {
      id,
      notebookId,
    });
  },

  /**
   * Sets or unsets favorite status for a note in SQLite.
   */
  async setFavorite(id: string, isFavorite: boolean): Promise<Note> {
    return await invoke<Note>("set_note_favorite", { id, isFavorite });
  },

  /**
   * Toggles favorite status for a note in SQLite.
   */
  async toggleFavorite(id: string): Promise<Note> {
    return await invoke<Note>("toggle_note_favorite", { id });
  },

  /**
   * Sets or unsets pinned status for a note in SQLite.
   */
  async setPinned(id: string, isPinned: boolean): Promise<Note> {
    return await invoke<Note>("set_note_pinned", { id, isPinned });
  },

  /**
   * Toggles pinned status for a note in SQLite.
   */
  async togglePinned(id: string): Promise<Note> {
    return await invoke<Note>("toggle_note_pinned", { id });
  },

  /**
   * Sets or unsets hidden status for a note in SQLite.
   */
  async setHidden(id: string, isHidden: boolean): Promise<Note> {
    return await invoke<Note>("set_note_hidden", { id, isHidden });
  },

  /**
   * Toggles hidden status for a note in SQLite.
   */
  async toggleHidden(id: string): Promise<Note> {
    return await invoke<Note>("toggle_note_hidden", { id });
  },

  /**
   * Lists all favorite, non-deleted notes ordered by modified date.
   */
  async listFavorites(
    contentLimit: number = 300,
    limit: number = DEFAULT_PAGE_SIZE,
    offset: number = 0,
    includeHidden: boolean = false
  ): Promise<Note[]> {
    return await invoke<Note[]>("list_favorite_notes", {
      contentLimit: contentLimit ?? null,
      limit,
      offset,
      includeHidden,
    });
  },

  /**
   * Retrieves canonical note metadata including tags, notebook path, and content metrics (Task 29, 33).
   */
  async getMetadata(noteId: string): Promise<NoteMetadata | null> {
    return await invoke<NoteMetadata | null>("get_note_metadata", { noteId });
  },

  /**
   * Retrieves human-readable notebook path for a note (Task 33).
   */
  async getNotebookPath(noteId: string): Promise<string> {
    return await invoke<string>("get_note_notebook_path", { noteId });
  },

  /**
   * Retrieves lightweight trashed note items (Phase 8, Task 10).
   */
  async listTrashed(
    limit: number = DEFAULT_PAGE_SIZE,
    offset: number = 0,
    includeHidden: boolean = false
  ): Promise<TrashedNoteItem[]> {
    return await invoke<TrashedNoteItem[]>("list_trashed_notes", {
      limit,
      offset,
      includeHidden,
    });
  },

  /**
   * Soft-deletes a note by ID (Phase 8, Task 5 & 9).
   */
  async softDelete(id: string): Promise<Note> {
    return await invoke<Note>("soft_delete_note", { id });
  },

  /**
   * Restores a note by ID from Trash (Phase 8, Task 6 & 9).
   */
  async restoreNote(id: string): Promise<Note> {
    return await invoke<Note>("restore_note", { id });
  },

  /**
   * Permanently deletes a note by ID from Trash (Phase 8, Task 7 & 9).
   */
  async permanentlyDelete(id: string): Promise<PermanentDeleteResult> {
    return await invoke<PermanentDeleteResult>("permanently_delete_note", { id });
  },

  /**
   * Empties the entire Trash (Phase 8, Task 8 & 9).
   */
  async emptyTrash(): Promise<EmptyTrashResult> {
    return await invoke<EmptyTrashResult>("empty_trash");
  },
};
