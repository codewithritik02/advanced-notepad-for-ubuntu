export interface NoteSessionViewState {
  cursorStart: number;
  cursorEnd: number;
  scrollTop: number;
}

export interface SessionViewCache {
  get(noteId: string): NoteSessionViewState | undefined;
  set(noteId: string, state: NoteSessionViewState): void;
  clear(): void;
  size(): number;
}

/**
 * Bounded LRU cache storing editor cursor and scroll position per note for the active session.
 */
export function createSessionViewCache(maxEntries: number = 200): SessionViewCache {
  const limit = Math.max(1, Math.floor(maxEntries));
  const entries = new Map<string, NoteSessionViewState>();

  return {
    get(noteId: string): NoteSessionViewState | undefined {
      const existing = entries.get(noteId);
      if (!existing) return undefined;
      // Refresh insertion order for LRU eviction.
      entries.delete(noteId);
      entries.set(noteId, existing);
      return existing;
    },
    set(noteId: string, state: NoteSessionViewState): void {
      if (entries.has(noteId)) {
        entries.delete(noteId);
      } else if (entries.size >= limit) {
        const oldestKey = entries.keys().next().value;
        if (oldestKey !== undefined) entries.delete(oldestKey);
      }
      entries.set(noteId, state);
    },
    clear(): void {
      entries.clear();
    },
    size(): number {
      return entries.size;
    },
  };
}
