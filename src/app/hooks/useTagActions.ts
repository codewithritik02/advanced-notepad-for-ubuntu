import { useCallback, type MutableRefObject } from "react";
import type { NavItemId } from "../../components/Sidebar/Sidebar";

interface UseTagActionsOptions {
  createTag: (name: string) => Promise<unknown>;
  renameTag: (id: string, newName: string) => Promise<unknown>;
  deleteTag: (id: string) => Promise<unknown>;
  selectedTagId: string | null;
  selectedNoteId: string | null;
  selectAllNotes: () => void;
  setActiveNavId: (id: NavItemId) => void;
  refreshNoteCounts: () => Promise<void>;
  loadNoteTags: () => Promise<unknown>;
  inFlightMutationsRef: MutableRefObject<Set<string>>;
}

/**
 * Coordinates tag create/rename/delete actions with duplicate-click guards and count refresh.
 */
export function useTagActions({
  createTag,
  renameTag,
  deleteTag,
  selectedTagId,
  selectedNoteId,
  selectAllNotes,
  setActiveNavId,
  refreshNoteCounts,
  loadNoteTags,
  inFlightMutationsRef,
}: UseTagActionsOptions) {
  const handleCreateTag = useCallback(
    async (name: string) => {
      await createTag(name);
    },
    [createTag]
  );

  const handleRenameTag = useCallback(
    async (id: string, newName: string) => {
      await renameTag(id, newName);
      await refreshNoteCounts();
      if (selectedNoteId) {
        await loadNoteTags();
      }
    },
    [renameTag, refreshNoteCounts, selectedNoteId, loadNoteTags]
  );

  const handleDeleteTag = useCallback(
    async (id: string) => {
      if (inFlightMutationsRef.current.has(id)) return;
      inFlightMutationsRef.current.add(id);
      try {
        await deleteTag(id);
        if (selectedTagId === id) {
          selectAllNotes();
          setActiveNavId("all-notes");
        }
        await refreshNoteCounts();
        if (selectedNoteId) {
          await loadNoteTags();
        }
      } finally {
        inFlightMutationsRef.current.delete(id);
      }
    },
    [
      deleteTag,
      selectedTagId,
      selectAllNotes,
      setActiveNavId,
      refreshNoteCounts,
      selectedNoteId,
      loadNoteTags,
      inFlightMutationsRef,
    ]
  );

  return { handleCreateTag, handleRenameTag, handleDeleteTag };
}
