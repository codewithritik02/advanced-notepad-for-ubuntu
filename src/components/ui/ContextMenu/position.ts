/**
 * Pure geometry and keyboard-navigation helpers for `<ContextMenu>`.
 * Kept DOM-free so they can be verified directly in Node.js unit tests.
 */

export interface ContextMenuNavEntry {
  type?: "item" | "separator";
  disabled?: boolean;
}

export interface ClampedPoint {
  left: number;
  top: number;
}

/**
 * Clamps a context menu's top-left corner inside the viewport bounds with `margin`.
 * Prefers flipping left/up when opening near the right/bottom edge so the menu
 * never covers the pointer needlessly or clips off-screen.
 */
export function clampMenuPosition(
  x: number,
  y: number,
  menuWidth: number,
  menuHeight: number,
  viewportWidth: number,
  viewportHeight: number,
  margin = 8,
): ClampedPoint {
  const safeWidth = Math.max(0, viewportWidth - margin * 2);
  const safeHeight = Math.max(0, viewportHeight - margin * 2);

  let left = x;
  if (left + menuWidth > viewportWidth - margin) {
    left = x - menuWidth;
  }
  if (left + menuWidth > viewportWidth - margin) {
    left = viewportWidth - margin - menuWidth;
  }
  if (left < margin) {
    left = safeWidth >= menuWidth ? margin : Math.max(0, margin);
  }

  let top = y;
  if (top + menuHeight > viewportHeight - margin) {
    top = y - menuHeight;
  }
  if (top + menuHeight > viewportHeight - margin) {
    top = viewportHeight - margin - menuHeight;
  }
  if (top < margin) {
    top = safeHeight >= menuHeight ? margin : Math.max(0, margin);
  }

  return { left: Math.round(left), top: Math.round(top) };
}

/**
 * Finds the next focusable (non-separator, non-disabled) item index moving by `delta` (+1 or -1).
 * Returns -1 when no enabled items exist.
 */
export function getNextEnabledIndex(
  items: ContextMenuNavEntry[],
  currentIndex: number,
  delta: 1 | -1,
): number {
  const len = items.length;
  if (len === 0) return -1;

  for (let step = 1; step <= len; step++) {
    const start = currentIndex < 0 ? (delta === 1 ? -1 : 0) : currentIndex;
    const candidate = (start + delta * step + len * 2) % len;
    const entry = items[candidate];
    if (entry && entry.type !== "separator" && !entry.disabled) {
      return candidate;
    }
  }
  return -1;
}
