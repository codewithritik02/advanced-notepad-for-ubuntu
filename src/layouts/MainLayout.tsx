import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { SidebarStateContext } from "./sidebarState";
import {
  SIDEBAR_WIDTH_DEFAULT,
  SIDEBAR_WIDTH_KEY_STEP,
  SIDEBAR_WIDTH_MIN,
  clampSidebarWidth,
  getSidebarMaxWidth,
} from "../hooks/sidebarWidthMath";
import "./MainLayout.css";

export interface MainLayoutProps {
  topBar?: React.ReactNode;
  sidebar?: React.ReactNode;
  notesList?: React.ReactNode;
  editor?: React.ReactNode;
  /** Keep the sidebar open. When false it collapses to an icon rail and opens on hover. */
  isSidebarPinned?: boolean;
  onToggleSidebarPin?: () => void;
  /** Controlled expanded width in pixels (default 260px). */
  sidebarWidth?: number;
  onSidebarWidthChange?: (width: number) => void;
  onResetSidebarWidth?: () => void;
}

/** Small delays so sweeping the pointer across the rail does not flicker the sidebar open. */
const OPEN_DELAY_MS = 90;
const CLOSE_DELAY_MS = 260;

export const MainLayout: React.FC<MainLayoutProps> = ({
  topBar,
  sidebar,
  notesList,
  editor,
  isSidebarPinned = true,
  onToggleSidebarPin,
  sidebarWidth = SIDEBAR_WIDTH_DEFAULT,
  onSidebarWidthChange,
  onResetSidebarWidth,
}) => {
  const [isRevealed, setIsRevealed] = useState(false);
  const [isResizing, setIsResizing] = useState(false);
  const timerRef = useRef<number | null>(null);
  const sidebarPaneRef = useRef<HTMLElement>(null);
  const dragStateRef = useRef<{
    pointerId: number;
    startX: number;
    startWidth: number;
    latestWidth: number;
    rafId: number | null;
  } | null>(null);

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const reveal = useCallback(
    (open: boolean, immediate = false) => {
      clearTimer();
      if (immediate) {
        setIsRevealed(open);
        return;
      }
      timerRef.current = window.setTimeout(
        () => {
          timerRef.current = null;
          setIsRevealed(open);
        },
        open ? OPEN_DELAY_MS : CLOSE_DELAY_MS,
      );
    },
    [clearTimer],
  );

  useEffect(() => {
    return () => {
      clearTimer();
      const drag = dragStateRef.current;
      if (drag?.rafId !== null && drag?.rafId !== undefined) {
        window.cancelAnimationFrame(drag.rafId);
      }
    };
  }, [clearTimer]);

  const isOpen = isSidebarPinned || isRevealed;

  const handleTogglePin = useCallback(() => {
    // Unpinning collapses right away instead of waiting for the pointer to leave.
    if (isSidebarPinned) reveal(false, true);
    onToggleSidebarPin?.();
  }, [isSidebarPinned, onToggleSidebarPin, reveal]);

  const sidebarState = useMemo(
    () => ({
      isCompact: !isOpen,
      isPinned: isSidebarPinned,
      togglePin: onToggleSidebarPin ? handleTogglePin : undefined,
    }),
    [isOpen, isSidebarPinned, onToggleSidebarPin, handleTogglePin],
  );

  const leaveIfOutside = (event: { currentTarget: Element; relatedTarget: EventTarget | null }) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) reveal(false);
  };

  // Zero-rerender drag resizing: mutates the CSS variable inside rAF during pointermove
  // and commits the final clamped width to React/storage only on pointerup.
  const handleResizePointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!isSidebarPinned || !onSidebarWidthChange || event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    const startWidth = sidebarPaneRef.current?.getBoundingClientRect().width ?? sidebarWidth;
    dragStateRef.current = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startWidth,
      latestWidth: clampSidebarWidth(startWidth, window.innerWidth),
      rafId: null,
    };
    setIsResizing(true);
  };

  const handleResizePointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragStateRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    const nextWidth = clampSidebarWidth(drag.startWidth + (event.clientX - drag.startX), window.innerWidth);
    drag.latestWidth = nextWidth;
    if (drag.rafId !== null) return;
    drag.rafId = window.requestAnimationFrame(() => {
      const current = dragStateRef.current;
      if (!current) return;
      current.rafId = null;
      sidebarPaneRef.current?.style.setProperty("--sidebar-expanded-width", `${current.latestWidth}px`);
    });
  };

  const finishResize = (event: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragStateRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    if (drag.rafId !== null) {
      window.cancelAnimationFrame(drag.rafId);
    }
    const finalWidth = drag.latestWidth;
    dragStateRef.current = null;
    setIsResizing(false);
    sidebarPaneRef.current?.style.setProperty("--sidebar-expanded-width", `${finalWidth}px`);
    onSidebarWidthChange?.(finalWidth);
  };

  const handleResizeKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (!isSidebarPinned || !onSidebarWidthChange) return;
    const max = getSidebarMaxWidth(window.innerWidth);
    if (event.key === "ArrowLeft") {
      event.preventDefault();
      onSidebarWidthChange(clampSidebarWidth(sidebarWidth - SIDEBAR_WIDTH_KEY_STEP, window.innerWidth));
    } else if (event.key === "ArrowRight") {
      event.preventDefault();
      onSidebarWidthChange(clampSidebarWidth(sidebarWidth + SIDEBAR_WIDTH_KEY_STEP, window.innerWidth));
    } else if (event.key === "Home") {
      event.preventDefault();
      onSidebarWidthChange(SIDEBAR_WIDTH_MIN);
    } else if (event.key === "End") {
      event.preventDefault();
      onSidebarWidthChange(max);
    } else if (event.key === "Enter") {
      event.preventDefault();
      onResetSidebarWidth?.();
    }
  };

  const sidebarStyle = useMemo(
    () => ({ "--sidebar-expanded-width": `${sidebarWidth}px` } as React.CSSProperties),
    [sidebarWidth],
  );

  const effectiveMaxWidth =
    typeof window !== "undefined" ? getSidebarMaxWidth(window.innerWidth) : 520;

  return (
    <div className={`app-container${isResizing ? " is-resizing-sidebar" : ""}`}>
      <header className="app-topbar">
        {topBar ?? (
          <div className="topbar-placeholder">Personal Notepad</div>
        )}
      </header>

      <div className="app-body">
        <SidebarStateContext.Provider value={sidebarState}>
          <aside
            className={`app-pane app-sidebar-pane ${isSidebarPinned ? "is-pinned" : "is-unpinned"} ${isOpen ? "is-open" : "is-collapsed"} ${isResizing ? "is-resizing" : ""}`}
            aria-label="Sidebar navigation"
            ref={sidebarPaneRef}
            style={sidebarStyle}
            onPointerEnter={(event) => {
              if (event.pointerType !== "touch") reveal(true);
            }}
            onPointerLeave={() => reveal(false)}
            onFocusCapture={() => reveal(true, true)}
            onBlurCapture={leaveIfOutside}
            onDragEnter={() => reveal(true, true)}
            onDragLeave={leaveIfOutside}
          >
            <div className="app-sidebar-surface">
              {sidebar ?? (
                <>
                  <div className="pane-header">Navigation</div>
                  <div className="pane-content">Sidebar Pane</div>
                </>
              )}
            </div>
            {isSidebarPinned && onSidebarWidthChange && (
              <div
                className={`sidebar-resize-handle${isResizing ? " is-active" : ""}`}
                role="separator"
                aria-orientation="vertical"
                aria-label="Resize sidebar"
                aria-valuemin={SIDEBAR_WIDTH_MIN}
                aria-valuemax={effectiveMaxWidth}
                aria-valuenow={sidebarWidth}
                tabIndex={0}
                title="Drag to resize sidebar (double-click to reset)"
                onPointerDown={handleResizePointerDown}
                onPointerMove={handleResizePointerMove}
                onPointerUp={finishResize}
                onPointerCancel={finishResize}
                onDoubleClick={() => onResetSidebarWidth?.()}
                onKeyDown={handleResizeKeyDown}
              />
            )}
          </aside>
        </SidebarStateContext.Provider>

        <section className="app-pane app-notes-list-pane" aria-label="Notes list">
          {notesList ?? (
            <>
              <div className="pane-header">Notes</div>
              <div className="pane-content">Notes List Pane</div>
            </>
          )}
        </section>

        <main className="app-pane app-editor-pane" aria-label="Note editor">
          {editor ?? (
            <>
              <div className="pane-header">Editor</div>
              <div className="pane-content">Editor Pane</div>
            </>
          )}
        </main>
      </div>
    </div>
  );
};

export default MainLayout;
