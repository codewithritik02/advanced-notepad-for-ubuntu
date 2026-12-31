import { useCallback, type MutableRefObject } from "react";
import type { NavItemId } from "../../components/Sidebar/Sidebar";
import type { Notebook } from "../../features/notebooks";

interface UseNotebookActionsOptions {
  notebooks: Notebook[];
  activeNavId: NavItemId;
  selectedNotebookId: string | null;
  createNotebook: (name: string, parentId?: string | null) => Promise<Notebook>;
  renameNotebook: (id: string, newName: string) => Promise<unknown>;
  moveNotebook: (id: string, newParentId: string | null) => Promise<unknown>;
  deleteNotebook: (id: string) => Promise<unknown>;
  expandNotebook: (id: string) => void;
  selectNotebook: (id: string, list: Notebook[]) => void;
  selectUnfiled: () => void;
  setActiveNavId: (id: NavItemId) => void;
  setCreateModalState: (state: {
    isOpen: boolean;
    parentId: string | null;
    parentName: string | null;
  }) => void;
  loadNotebooks: () => Promise<unknown>;
  loadNotes: (overrideNavId?: NavItemId, overrideNotebookId?: string | null) => Promise<unknown>;
  refreshNoteCounts: () => Promise<void>;
  editorSaveRef: MutableRefObject<(() => void | Promise<void>) | null>;
  inFlightMutationsRef: MutableRefObject<Set<string>>;
}

/**
 * Coordinates notebook creation, rename, move, and delete actions with duplicate-click guards.
 */
export function useNotebookActions({
  notebooks,
  activeNavId,
  selectedNotebookId,
  createNotebook,
  renameNotebook,
  moveNotebook,
  deleteNotebook,
  expandNotebook,
  selectNotebook,
  selectUnfiled,
  setActiveNavId,
  setCreateModalState,
  loadNotebooks,
  loadNotes,
  refreshNoteCounts,
  editorSaveRef,
  inFlightMutationsRef,
}: UseNotebookActionsOptions) {
  const handleOpenCreateNotebook = useCallback(
    (requestedParentId?: string | null) => {
      let targetParentId: string | null = null;
      let targetParentName: string | null = null;

      if (requestedParentId !== undefined) {
        targetParentId = requestedParentId;
      } else if (activeNavId === "notebook" && selectedNotebookId) {
        targetParentId = selectedNotebookId;
      }

      if (targetParentId) {
        const parentNb = notebooks.find((nb) => nb.id === targetParentId);
        targetParentName = parentNb ? parentNb.name : null;
      }

      setCreateModalState({
        isOpen: true,
        parentId: targetParentId,
        parentName: targetParentName,
      });
    },
    [activeNavId, selectedNotebookId, notebooks, setCreateModalState]
  );

  const handleCreateNotebook = useCallback(
    async (name: string, parentId?: string | null) => {
      const created = await createNotebook(name, parentId);
      if (parentId) {
        expandNotebook(parentId);
      }
      selectNotebook(created.id, [...notebooks, created]);
      setActiveNavId("notebook");
    },
    [createNotebook, expandNotebook, selectNotebook, setActiveNavId, notebooks]
  );

  const handleRenameNotebook = useCallback(
    async (id: string, newName: string) => {
      await renameNotebook(id, newName);
    },
    [renameNotebook]
  );

  const handleMoveNotebook = useCallback(
    async (id: string, newParentId: string | null) => {
      if (inFlightMutationsRef.current.has(id)) return;
      inFlightMutationsRef.current.add(id);
      try {
        await editorSaveRef.current?.();
        await moveNotebook(id, newParentId);
        if (newParentId) {
          expandNotebook(newParentId);
        }
        // Reload so the tree and note paths reflect the new hierarchy
        await loadNotebooks();
        await refreshNoteCounts();
      } finally {
        inFlightMutationsRef.current.delete(id);
      }
    },
    [moveNotebook, expandNotebook, loadNotebooks, refreshNoteCounts, editorSaveRef, inFlightMutationsRef]
  );

  const handleDeleteNotebook = useCallback(
    async (id: string) => {
      if (inFlightMutationsRef.current.has(id)) return;
      inFlightMutationsRef.current.add(id);
      try {
        await editorSaveRef.current?.();
        await deleteNotebook(id);
        if (selectedNotebookId === id) {
          selectUnfiled();
          setActiveNavId("unfiled");
          await loadNotes("unfiled", null);
        } else {
          await loadNotes();
        }
        await loadNotebooks();
        await refreshNoteCounts();
      } finally {
        inFlightMutationsRef.current.delete(id);
      }
    },
    [
      deleteNotebook,
      selectedNotebookId,
      selectUnfiled,
      setActiveNavId,
      loadNotes,
      loadNotebooks,
      refreshNoteCounts,
      editorSaveRef,
      inFlightMutationsRef,
    ]
  );

  return {
    handleOpenCreateNotebook,
    handleCreateNotebook,
    handleRenameNotebook,
    handleMoveNotebook,
    handleDeleteNotebook,
  };
}
