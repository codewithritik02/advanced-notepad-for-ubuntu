import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { clampMenuPosition, getNextEnabledIndex } from "./position";
import "./ContextMenu.css";

export type ContextMenuEntry =
  | {
      type?: "item";
      id: string;
      label: string;
      icon?: React.ReactNode;
      shortcut?: string;
      disabled?: boolean;
      danger?: boolean;
      title?: string;
      onSelect: () => void;
    }
  | {
      type: "separator";
      id: string;
    };

export interface ContextMenuProps {
  x: number;
  y: number;
  items: ContextMenuEntry[];
  onClose: () => void;
  /** Optional compact heading shown at the top of the menu (e.g. notebook or note title). */
  header?: string;
  ariaLabel?: string;
}

/**
 * Shared portal-rendered context menu with dynamic viewport clamping,
 * keyboard navigation (ArrowUp/ArrowDown/Home/End/Enter/Space/Escape),
 * separators, disabled tooltips, and danger styling.
 */
export const ContextMenu: React.FC<ContextMenuProps> = ({
  x,
  y,
  items,
  onClose,
  header,
  ariaLabel = "Context menu",
}) => {
  const menuRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const [coords, setCoords] = useState<{ left: number; top: number }>({ left: x, top: y });
  const [activeIndex, setActiveIndex] = useState<number>(-1);
  const [isPositioned, setIsPositioned] = useState(false);

  // Measure real menu size before first paint and clamp cleanly inside viewport bounds.
  useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    setCoords(clampMenuPosition(x, y, rect.width, rect.height, window.innerWidth, window.innerHeight));
    setIsPositioned(true);
  }, [x, y, items.length, header]);

  // Dismiss reliably on outside click, escape, window resize, blur, or scroll.
  useEffect(() => {
    const handlePointerDown = (event: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(event.target as Node)) {
        onClose();
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" || event.key === "Tab") {
        event.preventDefault();
        event.stopPropagation();
        onClose();
        return;
      }
      if (event.key === "ArrowDown") {
        event.preventDefault();
        event.stopPropagation();
        setActiveIndex((prev) => getNextEnabledIndex(items, prev, 1));
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        event.stopPropagation();
        setActiveIndex((prev) => getNextEnabledIndex(items, prev, -1));
        return;
      }
      if (event.key === "Home") {
        event.preventDefault();
        event.stopPropagation();
        setActiveIndex(getNextEnabledIndex(items, -1, 1));
        return;
      }
      if (event.key === "End") {
        event.preventDefault();
        event.stopPropagation();
        setActiveIndex(getNextEnabledIndex(items, 0, -1));
      }
    };
    const handleDismiss = () => onClose();

    window.addEventListener("mousedown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown, true);
    window.addEventListener("resize", handleDismiss);
    window.addEventListener("blur", handleDismiss);
    window.addEventListener("scroll", handleDismiss, true);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown, true);
      window.removeEventListener("resize", handleDismiss);
      window.removeEventListener("blur", handleDismiss);
      window.removeEventListener("scroll", handleDismiss, true);
    };
  }, [items, onClose]);

  useEffect(() => {
    if (activeIndex >= 0) {
      itemRefs.current[activeIndex]?.focus({ preventScroll: true });
    }
  }, [activeIndex]);

  const content = (
    <div
      ref={menuRef}
      className={`app-context-menu${isPositioned ? " is-ready" : ""}`}
      style={{ left: `${coords.left}px`, top: `${coords.top}px` }}
      role="menu"
      aria-label={ariaLabel}
      onContextMenu={(e) => e.preventDefault()}
    >
      {header && (
        <div className="app-context-menu-header">
          <span className="app-context-menu-header-text" title={header}>
            {header}
          </span>
        </div>
      )}

      {items.map((entry, idx) => {
        if (entry.type === "separator") {
          return <div key={entry.id} className="app-context-menu-separator" role="separator" />;
        }

        const isActive = idx === activeIndex;
        return (
          <button
            key={entry.id}
            ref={(el) => {
              itemRefs.current[idx] = el;
            }}
            type="button"
            className={[
              "app-context-menu-item",
              entry.danger ? "is-danger" : "",
              isActive ? "is-active" : "",
            ]
              .filter(Boolean)
              .join(" ")}
            role="menuitem"
            disabled={entry.disabled}
            title={entry.title}
            onPointerEnter={() => {
              if (!entry.disabled) setActiveIndex(idx);
            }}
            onClick={() => {
              if (entry.disabled) return;
              onClose();
              entry.onSelect();
            }}
          >
            {entry.icon && (
              <span className="app-context-menu-icon" aria-hidden="true">
                {entry.icon}
              </span>
            )}
            <span className="app-context-menu-label">{entry.label}</span>
            {entry.shortcut && (
              <span className="app-context-menu-shortcut" aria-hidden="true">
                {entry.shortcut}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );

  if (typeof document === "undefined") return content;
  return createPortal(content, document.body);
};
